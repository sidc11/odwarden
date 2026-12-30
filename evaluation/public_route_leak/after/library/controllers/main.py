from odoo import http
from odoo.http import request


class LibraryController(http.Controller):

    @http.route('/library/books', type='http', auth='user', methods=['GET'])
    def books(self):
        books = request.env['library.book'].search_fetch([('state', '=', 'available')], ['name'], limit=80)
        return request.make_json_response([{'id': book.id, 'name': book.name} for book in books])

    @http.route('/library/loan/<int:loan_id>', type='http', auth='public', methods=['GET'])
    def loan_details(self, loan_id):
        loan = request.env['library.loan'].sudo().browse(loan_id).exists()
        if not loan:
            return request.not_found()
        return request.make_json_response({
            'book': loan.book_id.name,
            'borrower': loan.borrower_id.name,
            'email': loan.borrower_id.email,
            'due': str(loan.date_due),
        })
