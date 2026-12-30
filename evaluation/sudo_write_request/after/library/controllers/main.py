from odoo import http
from odoo.http import request


class LibraryController(http.Controller):

    @http.route('/library/books', type='http', auth='user', methods=['GET'])
    def books(self):
        books = request.env['library.book'].search_fetch([('state', '=', 'available')], ['name'], limit=80)
        return request.make_json_response([{'id': book.id, 'name': book.name} for book in books])

    @http.route('/library/loan/<int:loan_id>/update', type='http', auth='user', methods=['POST'])
    def update_loan(self, loan_id, **post):
        loan = request.env['library.loan'].sudo().browse(loan_id).exists()
        if not loan:
            return request.not_found()
        loan.write(post)
        return request.redirect('/my')
